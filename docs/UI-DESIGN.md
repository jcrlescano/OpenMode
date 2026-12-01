# OpenMode — UI design

How the app looks, and how each device ends up with its own page. Read §4 before adding a device or a control: **there is no per-device UI code.** A device's page is built from what its driver says it can do.

**Design files in the repo:**
- `docs/design/system/`: `tokens.json` (the source of truth for the Rust theme), the README, and one folder per component with a `preview.html`.
- `docs/design/screens/`: the screen mockups (`*.dc.html`, light and dark).

---

## 1. Principles

1. **A calm screen means every device is fine.** Batteries are drawn in `ink` and only take color past a threshold (`warn` at 30%, `danger` at 15%) or while charging (`accent`).
2. **Every state has a word.** Color and dots only back up the text ("Charging", "Asleep", "Untested").
3. **The device is the source of truth.** After every write we read the value back, and the UI shows what the device reports, not what we sent.
4. **One interactive hue.** `accent` marks only things you can act on, plus the selected and charging states.
5. **No idle cost.** No looping animations. The window redraws only when the engine publishes a new snapshot.
6. **Describe, don't draw.** Drivers describe capabilities and settings; the UI decides how they look. A new device should need no UI code.

## 2. Surfaces

| Surface | Process | When it shows | Size | Code | Canvas artboard |
|---|---|---|---|---|---|
| Tray icon | main | Always | 16/20/24/32 px (DPI-aware) | `om-app/src/icon.rs` | (drawn at runtime with tiny-skia) |
| Taskbar indicator | main | While a wireless device is connected | one glyph + % per device | `indicator.rs`, `taskbar.rs` | (DECISIONS #10) |
| Tray flyout | main | Left-click on the tray icon or the indicator | 360 × 480, anchored to the tray corner | `flyout.rs` (native, tiny-skia + GDI text) | TrayFlyout |
| Control window | window (`--window`) | "Open", a double-click on the tray, or the flyout's button | 960 × 640 default, two columns from 880 px of content | `om-app/src/window/` (GPUI) | Main, Headset, HeadsetEq, Buttons, Profiles, Settings, Empty (the keyboard page is drawn from its settings, with no canvas screen of its own yet) |
| Toast | main | Low/critical battery | Windows native | `app.rs` (shell balloon, `NIF_INFO`) | |
| Confirm | window | Host mode, first write to an untested device | inline banner on the page | `view.rs` (`Pending`) | |

The tray, flyout and indicator are drawn natively in the always-running main process; only the control window uses GPUI, in its own short-lived process (DECISIONS #8). Both read the same data: the engine's snapshot. The tray, flyout and indicator show only devices with a battery (DECISIONS #12); a wired keyboard has only its window page.

### Tray icon
- It shows the **lowest battery** of the connected devices, as a tiny battery outline with a fill bar and the number when space allows (24 px and up). Colors follow the BatteryGauge thresholds, plus a charging bolt.
- Tooltip: one line per device, `Mouse 87% · Headset 58% charging`.
- Right-click menu: Open, Profile ▸, Refresh, Show on taskbar, Start with Windows ✓, Exit.

## 3. Navigation

```
Tray icon ──left click──▶ Flyout ──"Open OpenMode"──▶ Control window
          └─right click─▶ Menu

Control window
├─ Sidebar: PROFILE (ProfileSwitcher: the profile in use; opens a list in place,
│                    closed by a pick, Esc or a click anywhere else)
├─ Sidebar: DEVICES (one row per device; asleep ones stay, muted)
│   └─ Device page, built from the device's capabilities (§4)
│       ├─ "Edit buttons" ─▶ Buttons page   (mice with remappable buttons)
│       └─ "Equalizer"    ─▶ Equalizer page (headsets with EQ bands)
└─ Sidebar: APP
    ├─ Profiles  → profile list · profile detail · app rules
    └─ Settings  → theme · battery alerts · taskbar · start with Windows · about
```

- With no devices, the window shows the **Empty** state: "No devices found" with a Refresh button.
- If the tray app isn't running, it shows "Can't reach OpenMode".

## 4. How each device gets its page

### 4a. The data path

```
Driver (om-devices)            Engine (om-engine)                 Window (om-app/src/window)
───────────────────            ──────────────────                 ──────────────────────────
impl Device for …              read_controls() on connect         Root::device_page(&DeviceDto)
  battery()  -> Some/None  ─┐  and after every write              ├─ header: name, pills, vendor/mode
  dpi()      -> Some/None   ├─▶ DeviceState ─▶ DeviceDto ──pipe──▶├─ banners
  buttons()  -> Some/None   │   (core.rs)      (ipc.rs, serde)     └─ panels: one per thing the DTO has
  settings() -> describe() ─┘
                [SettingDesc…]
```

1. **The driver declares what the device can do.** `om_core::Device` has one accessor per capability (`battery()`, `dpi()`, `buttons()`, `settings()`, …). Each returns `None` by default; a driver returns `Some` only for what this device actually has. Logitech drivers decide at runtime from the mouse's HID++ feature table, HyperX drivers from their `HyperxSpec`.
2. **Simple knobs are described, not coded.** `settings().describe()` returns a list of `SettingDesc { id, label, group, kind, write_only, untested, depends_on }`. `kind` is `Toggle`, `Range { min, max, step, unit }`, `Choice(&[(key, label)])` or `Color { presets }`. That one list is all the UI needs to draw, validate and save a setting.
3. **The engine reads everything once** when the device connects (`read_controls` in `om-engine/src/core.rs`) and again after each write, and keeps it in a `DeviceState`.
4. **The snapshot crosses the process boundary as data.** `DeviceState` becomes a `DeviceDto` (`om-engine/src/ipc.rs`): `kind`, `support`, `connection`, `battery`, `dpi`, `buttons`, `setup` and `settings: Vec<SettingDto>`. The window process receives it over the named pipe; it never sees a driver.
5. **The window draws whatever the DTO contains.** `Root::device_page` in `view.rs` has no `match` on vendor or model. It adds a panel for each part of the DTO that is present, in a fixed order.

The device's `kind` (mouse, headset, …) only picks the sidebar glyph. Two mice from different vendors get different pages only because their DTOs differ.

### 4b. Page anatomy

Built top to bottom by `device_page`:

1. **Header:** name (`title`), pills (Connected / Asleep / Disconnected, plus **Untested** when `support == "untested"`), and a caption: the vendor, plus "Host mode" or "Onboard mode" if the device has a `host_mode` setting.
2. **Banners** (`notices`, then the onboard check):
   - a confirmation waiting for the user (host mode, first write to an untested device or setting)
   - the last failed write
   - "Asleep": controls are disabled until the device wakes
   - "Onboard mode", with a "Switch to host mode" button, when the mouse has DPI or `report_rate` but host mode is off
3. **Panels, always in this order:**

   | Panel | Shown when | Drawn by |
   |---|---|---|
   | Battery | `has_battery` or a battery reading | `gauge` + `kv` (status, voltage, source) |
   | DPI | `dpi` is `Some` | `dpi_panel`: log slider snapped to the sensor's real steps, presets, ± buttons, DPI stage tiles |
   | Buttons | `buttons` has controls | `buttons_panel`: one line per button, and "Edit buttons" → the Buttons page (`buttons_page.rs`) |
   | Performance | a setting has `group: Performance` | one `setting_row` per setting |
   | Audio | a setting has `group: Audio`, or EQ bands exist | rows, plus an "Equalizer" row → the Equalizer page (`eq_page.rs`) |
   | Power | `group: Power` | rows |
   | Lighting | `group: Lighting` | rows |
   | Other | `group: Other` | rows |

   An empty group gets no panel. Settings in `group: Equalizer` never become rows; they are the bands of the Equalizer page.
4. **Layout:** `columns` puts panels in two columns at 880 px of content width and up, one column below. Battery is always first.

### 4c. Mapping descriptions to components

| What the driver describes | Component |
|---|---|
| `Battery` capability | BatteryGauge (lg) + key/value list |
| `Dpi` capability | DPI panel (Slider in log scale, presets, DpiStages tiles) |
| `Buttons` capability | Buttons panel + the remap editor page |
| `SettingKind::Toggle` | Switch in a SettingRow |
| `SettingKind::Range` | Slider in a SettingRow, with the unit after the value |
| `SettingKind::Choice` | SegmentedControl in a SettingRow (more than 6 options wrap; a dropdown is still to design) |
| `SettingKind::Color` | Colour picker (`color_picker.rs`): the preset swatches, then a colour box with the exact `#RRGGBB`. Clicking the box opens a colour field (hue across, saturation down; full value, since brightness is its own setting) to click or drag on, written on release. While a pick is being written, the picker shows it until the device confirms it. |
| `depends_on` not met | the row is greyed out, nothing is picked, and its hint shows under the label ("Used by Static and Breathing") |
| `Group::Equalizer` + `Range` | one upright slider per band on the Equalizer page, with presets |
| `write_only: true` | shows what OpenMode last sent; the engine sends it again when the device connects |
| `support: Untested` (whole device) | "Untested" pill + a one-time confirm before the first write in a session |
| `untested: true` (one setting) | the same confirm, for one feature of a verified device |
| `host_mode` setting off | Onboard-mode banner; DPI and `report_rate` locked |
| `Lighting` capability | not shown (CLI only, `om lighting`). The Razer keyboard's lighting reaches the page as settings in `Group::Lighting` instead (effect, colour, brightness). |

### 4d. Adding to the UI

| You're adding | UI work |
|---|---|
| A new device with existing capabilities | **None.** Its page appears from its DTO. |
| A new on/off, number or choice setting | **None.** Add a `SettingDesc` in the driver with the right `group` and `kind`. |
| A setting that needs a special control (a curve, a color) | Add a `SettingKind` variant in `om-core`, a `KindDto` in `ipc.rs`, and its arm in `setting_row`. Design it in the design system first. |
| A new kind of capability (haptics, lighting UI) | Add the accessor on `Device` (`om-core`), read it in `read_controls`, add a field to `DeviceDto`, then a `…_panel` in `view.rs` (or its own page file, like `eq_page.rs`) pushed in `device_page` in the right order. Design the panel on the canvas first. |
| A new group | Add it to `Group` (`om-core`), its string in `ipc.rs`, and its title in the group list in `device_page`. |

Keep the rule from §1: the page decides by *what the DTO has*, never by vendor or model name. If a device needs special handling, describe it (a flag on `SettingDesc` or a capability) so the next device with the same need gets it for free.

## 5. States to cover

| State | Where | Treatment |
|---|---|---|
| Connected | pill, sidebar | `connected` pill |
| Charging | gauge, pill, sidebar % | accent fill + "Charging" |
| Low / critical | gauge, sidebar %, tray icon, toast | warn/danger + word |
| Asleep / unreachable | sidebar, device page | muted, last reading, controls disabled with "Wake the device to change settings" |
| Disconnected (receiver gone) | sidebar | removed until it's plugged in again |
| Approximate reading | gauge | `~60%` |
| Write in progress | control | disabled (`busy`), then the read-back value |
| Write failed | page | banner with the device's error |
| Onboard mode (Logitech) | device page | warn banner + "Switch to host mode" (with a confirm) |
| Tray app not running | whole window | "Can't reach OpenMode" message |

## 6. Code map (`om-app/src/window/`)

| File | What |
|---|---|
| `mod.rs` | Starts GPUI; a reader thread for snapshots and a command thread for writes, both feeding the view through one channel, so the UI never blocks on I/O |
| `view.rs` | `Root`: page switching (`Page`), the sidebar, `device_page`, the shared components (`switch`, `segmented`, `slider`, `row`, `panel`, `gauge`, `banner`, …), and Settings |
| `buttons_page.rs` | The Buttons panel on the mouse page (`buttons_panel`) and the remap editor: one row per button, with mouse button, keys, media and DPI actions |
| `eq_page.rs` | The "Equalizer" row in Audio (`eq_row`) and the equalizer page: one upright slider per band, presets |
| `color_picker.rs` | The colour picker for `SettingKind::Color`: swatches, the colour box, and the colour field (a `SliderSpec` in 2-D `plane` mode, so it shares the slider's drag and arrow-key handling) |
| `profiles_page.rs` | Profiles, the ProfileSwitcher, app rules |
| `icons.rs`, `fonts.rs`, `line_edit.rs` | Glyphs (24 px grid, 1.8 px stroke), embedded fonts, the text field |

Components are methods on `Root` named after the design system's components (`switch` = Switch, `segmented` = SegmentedControl, `row` = SettingRow, `gauge` = BatteryGauge), so a design and its code are easy to match.

## 7. Theme in the Rust app

- `docs/design/system/tokens.json` → `om-app/build.rs` generates the theme at build time: `Theme::LIGHT` and `Theme::DARK`, used by the window, the flyout and the icons alike.
- **Follows the system theme** live (the window and its title bar), or a fixed Light/Dark from Settings, which the flyout also uses.
- **Fonts:** Space Grotesk, IBM Plex Sans and IBM Plex Mono (OFL), embedded and registered by the window process only. The fallbacks are Segoe UI Variable and Cascadia Mono.
- **Accessibility:**
  - Every control has a label.
  - Focus ring: 2 px `accent` with a 2 px gap, shown only after keyboard use.
  - Text contrast is at least 4.5:1 in both themes (checked when the tokens were made).
  - Keyboard: Tab / Shift+Tab move through controls, Enter or Space activates, arrows move a focused slider, Esc closes a confirmation or cancels a drag.

## 8. Still to design

- A dropdown for choices with more than 6 options (polling rate wraps today).
- A Logitech lighting panel (`Lighting` capability), once there's a mouse with lighting to check it on. Keyboard lighting is done (settings).
- A typed `#RRGGBB` field in the colour picker.
- Device glyphs in the header, and the drawn title bar from the canvas.
- Per-setting descriptions (`SettingDesc` has no description field yet).
- The first-run hint after the first device is found ("Pin the tray icon").
