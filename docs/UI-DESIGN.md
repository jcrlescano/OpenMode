# OpenMode — UI design

**Live design files:**
- **Design system:** https://claude.ai/artifact/Efj6Dkt6dsyJMMi34GEehm (tokens for light and dark, type, components)
- **Screens canvas:** https://claude.ai/artifact/WjmqYaqPi9R8TfxwcaWaAv (Light and Dark pages)

**Copies in the repo:**
- `docs/design/system/`: `tokens.json` is the source of truth for the Rust theme.
- `docs/design/screens/`: the screen mockups.

Both links are private until you share them.

---

## 1. Principles

1. **A calm screen means every device is fine.** Batteries are drawn in `ink` and only take color past a threshold (`warn` at 30%, `danger` at 15%) or while charging (`accent`).
2. **Every state has a word.** Color and dots only back up the text ("Charging", "Asleep", "Untested").
3. **The device is the source of truth.** After every write we read the value back, and the UI shows what the device reports, not what we sent.
4. **One interactive hue.** `accent` marks only things you can act on, plus the selected and charging states.
5. **No idle cost.** No looping animations. The window redraws only when the engine publishes a new snapshot.

## 2. Surfaces

| Surface | When it shows | Size | Canvas artboard |
|---|---|---|---|
| Tray icon | Always | 16/20/24/32 px (DPI-aware) | (drawn at runtime with tiny-skia) |
| Tray flyout | Left-click on the tray icon | 360 × 480, anchored to the tray corner. Drawn natively in the main process with tiny-skia, not GPUI (DECISIONS #8) | TrayFlyout |
| Main window | "Open", a double-click on the tray, or launching from Start | 1120 × 720 default, 720 × 480 minimum | Main, Headset, Profiles, Settings, Empty |
| Toast | Low/critical battery, write failed, profile switched (optional) | Windows native | Shell balloon notification (`NIF_INFO`), which Windows 10/11 shows as a toast. No WinRT or Start-menu shortcut is needed (M4) |
| Confirm dialog | Destructive or mode-changing actions | 440 wide, on `scrim` | (to design) |

### Tray icon
- It shows the **lowest battery** of the visible devices by default (configurable in Settings → "Tray icon shows").
- It's drawn as a tiny battery outline with a fill bar and the number when space allows (24 px and up).
  - Colors follow the same thresholds as BatteryGauge, plus a charging bolt overlay.
- Tooltip: one line per device, `Mouse 87% · Headset 58% charging`.
- Right-click menu: Open, Refresh now, Profile ▸, Start with Windows ✓, Exit.

## 3. Navigation

```
Tray icon ──left click──▶ Flyout ──"Open OpenMode"──▶ Main window
          └─right click─▶ Menu

Main window
├─ Sidebar: PROFILE, at the top (ProfileSwitcher: the profile in use; opens a list in place: None, each profile, Manage profiles…)
├─ Sidebar: DEVICES (one row per device; asleep ones stay, muted)
│   ├─ Device page (mouse)    → Battery · DPI · Performance · Buttons · [Lighting]
│   └─ Device page (headset)  → Battery · Audio · Power · [Info]
└─ Sidebar: APP
    ├─ Profiles               → profile list · profile detail · app rules
    └─ Settings               → General · Battery · Advanced · About
```

- With no devices, the main window opens on the **Empty** state, with Refresh and "Show HID interfaces" (which runs the same code as `om probe`).
- The window remembers the last selected device.

## 4. Device page anatomy

1. **Header:** glyph, device name (`title`), and pills (connection or power, support level). Next to the pills: a caption (vendor, host or onboard mode). On the right: Refresh. The profile picker lives in the sidebar (ProfileSwitcher), not in each device header.
2. **Banner (zero or one):** onboard mode, other software running (G HUB/NGENUITY), untested device, or a failed write.
3. **Panels, in capability order:**
   - Battery
   - The typed capabilities: DPI, Buttons, Lighting, Onboard profiles
   - The generic setting groups (Performance, Audio, Power, …), drawn from `SettingDesc`
4. **Layout:** two columns at 880 px of content width and up, one column below. Battery is always first.

### Mapping capabilities to components

| Engine | UI |
|---|---|
| `Battery` | BatteryGauge (lg) + key/value list (status, source) |
| `Dpi` | DpiStages |
| `Buttons` | Mapping list → "Edit buttons" opens the remap editor (milestone 9) |
| `Lighting` | Zone list + effect picker (milestone 9) |
| `OnboardProfiles` | Host/onboard mode row + banner |
| `SettingKind::Toggle` | Switch in a SettingRow |
| `SettingKind::Range` | Slider in a SettingRow |
| `SettingKind::Choice` (≤ 6) | SegmentedControl in a SettingRow |
| `SettingKind::Choice` (> 6) | Dropdown in a SettingRow (to design) |
| `Group::Equalizer` (Range bands) | "Equalizer" row in Audio → its own page: one upright slider per band, presets (canvas: Headset: equalizer) |
| `write_only` setting | Shows what OpenMode last sent; the engine sends it again when the device connects |
| `support: Untested` | "Untested" warn pill + a one-time confirm before the first write |
| `SettingDesc.untested` | The same pill and confirm, for one feature of a verified device (the EQ) |

## 5. States to cover

| State | Where | Treatment |
|---|---|---|
| Connected | pill, sidebar | `connected` pill |
| Charging | gauge, pill, sidebar % | accent fill + "Charging" |
| Low / critical | gauge, sidebar %, tray icon, toast | warn/danger + word |
| Asleep / unreachable | sidebar, device page | muted, last reading + time, gauge `unknown`, controls disabled with "Wake the device to change settings" |
| Disconnected (receiver gone) | sidebar | hidden after 10 min unless "Remember last readings" is on |
| Approximate reading | gauge | `~60%` |
| Write in progress | control | disabled, then the read-back value |
| Write failed | row | "Write failed" pill + device value + banner if repeated |
| Other software conflict | device page | warn banner |
| Onboard mode (Logitech) | device page | warn banner + "Switch to host mode" (confirm dialog) |

## 6. Theme in the Rust app

- `docs/design/system/tokens.json` → a `build.rs` in `om-app` generates `theme.rs`. It holds `pub struct Theme { surface_0: Hsla, … }` with `Theme::LIGHT` and `Theme::DARK`, plus spacing, radius and type constants.
- **Follows the system theme:** read `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme` at startup, and listen for `WM_SETTINGCHANGE` ("ImmersiveColorSet") to switch live. Settings → Theme can override it.
- **Fonts:** Space Grotesk, IBM Plex Sans and IBM Plex Mono (OFL), embedded with `include_bytes!` and registered with GPUI's text system. The fallbacks are Segoe UI Variable and Cascadia Mono.
- **Components:** one Rust module per design-system component (`ui/battery_gauge.rs`, `ui/setting_row.rs`, …). Names stay the same as in the design system, so design and code stay easy to map.
- **Accessibility:**
  - Every control has a label.
  - Focus ring: 2 px `accent`.
  - Text contrast is at least 4.5:1 in both themes (checked when the tokens were made).
  - Keyboard: Tab order follows the layout, arrows move inside segmented controls and DPI stages, and Esc closes the flyout and dialogs.

## 7. Still to design

- The confirm dialog: switch to host mode, reset buttons, first write to an Untested device.
- The button remap editor and the lighting editor (milestone 9).
- The dropdown for long choices.
- The tray icon pixel art at 16 px.
- The first-run / onboarding hint after the first device is found ("Pin the tray icon").
