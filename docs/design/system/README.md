open-peripherals is a native Windows app (Rust + GPUI) that monitors and controls wireless mice, headsets and keyboards. Its UI should feel like a precise instrument panel: quiet neutrals, one interactive blue, monospaced numbers, and color only when something needs attention.

## Content fundamentals

- **Voice:** plain, direct and technical when it helps. Talk to the user as "you" and refer to the device by its name or kind ("The mouse is in onboard mode"). Never say "we".
- **Casing:** sentence case for everything: buttons, labels, titles. Group labels use uppercase through the `label` style only.
- **Buttons are verbs:** "Apply profile", "Refresh now", "Switch to host mode". After a write, report the result: "Saved. The mouse reports 1000 Hz."
- **Errors** say what happened and how to fix it, with no apology: "Couldn't save polling rate. The mouse kept 500 Hz. Close G HUB and try again."
- **Numbers** always come with units. Use `DPI`, `Hz`, `mm`, `min`, `%` and `mV`, with a space before the unit except `%`: "1600 DPI", "1000 Hz", "87%".
- **Approximate values** start with `~` ("~60%"). Hex IDs are uppercase with a `0x` prefix ("HID++ 0x1004").
- No emoji, anywhere.

## Visual foundations

### Color
- Lay out the window as `surface-0` (window), with `surface-2` for the sidebar and `surface-1` for panels. Panels are set apart by a 1px `line` border, not by shadows.
- Text uses `ink`. Secondary text (descriptions, units, timestamps) uses `ink-muted`. Both pass 4.5:1 on `surface-0`, `surface-1` and `surface-2` in both themes.
- `accent` is the only interactive hue. Use it for the primary button, the selected state, switch on, slider fill, the active DPI stage, the focus ring, and charging. Never use it for decoration.
- `warn` (low battery, Untested, software conflict) and `danger` (critical battery, failed write, destructive action) always come with a word or an icon. They are told apart by lightness and by the label, not by hue alone.
- A battery is drawn in `ink` until it crosses a threshold, so a calm screen means every device is fine.
- Theme follows Windows (System), with a Light or Dark override in Settings. Both themes are designed: dark is not just an inverted light theme.

### Typography
- `title` (Space Grotesk 22/28) is for the device name. `heading` (Space Grotesk 15/20) is one per panel.
- `body` (IBM Plex Sans 14/20) is for running text and descriptions. `body-strong` is for labels and button text. `caption` (12/16) is for meta. `label` (11/14, uppercase, +0.06em) is for group headings.
- `data-xl` (IBM Plex Mono 40/44) is for the hero battery percentage. `data` (13/18) is for every other number. Numbers are always tabular.
- The app ships these three families (all OFL) embedded in the binary. The fallbacks are Segoe UI Variable and Cascadia Mono.

### Spacing and layout
- Use the 4px grid: `space-1` 4, `space-2` 8, `space-3` 12, `space-4` 16, `space-6` 24, `space-8` 32.
- The main window is 960 × 640 by default, with a minimum of 720 × 480. The sidebar is 264px wide. Content is padded by `space-6`, panels by `space-4`, and there's a `space-6` gap between panels.
- On the device page, panels go in one column under 880px of content width and two columns above it. The battery and status panel always comes first.
- The tray flyout is 360px wide, uses `radius-lg` and `shadow-flyout`, and is anchored to the tray corner.

### Shape and depth
- Radii: `radius-sm` for chips, battery cells and inputs. `radius-md` for buttons, rows and segmented controls. `radius-lg` for panels, the flyout and dialogs. `radius-pill` for pills and switches.
- `shadow-flyout` is only for floating surfaces (the flyout, menus, dialogs). Nothing inside the window has a shadow.
- Dialogs sit on `scrim`.

### States and motion
- Hover: `surface-3`. Selected: `accent-soft`. Focus: a 2px solid `accent` ring with a 2px offset. Disabled: 50% opacity.
- Motion is limited to 150 ms ease-out for switch thumbs and hover. There are no looping animations (no pulsing charge bars), which keeps idle CPU near zero. Respect reduced motion.
- A device that is asleep or disconnected stays visible, muted, with its last reading and its time.

## Iconography

- Line icons on a 24px grid, 1.8px stroke, round caps, drawn in `currentColor`. They're used at 16px and 18px.
- In the app we plan to use Lucide (ISC license), embedded as SVG paths. The device glyphs in these previews (mouse, headset, keyboard) are simple placeholders drawn for this system, not Lucide's own paths.
- Device kind always has a glyph: mouse, headset, keyboard, controller, other. Status always has a word, and the icon is optional.
- There's no logo yet, so the name is set in Space Grotesk.

## Components

- **Status:** BatteryGauge, StatusPill and Banner.
- **Actions:** Button.
- **Inputs:** Switch (Toggle), Slider (Range) and SegmentedControl (Choice). These map one-to-one to the engine's `SettingKind`, so every generic device setting renders without new UI code.
- **Layout:** SettingRow, the generic setting renderer.
- **Device controls:** DpiStages.
- **Navigation:** DeviceListItem, ProfileSwitcher (the profile in use, in the sidebar).

All component classes are prefixed `op-` in `components/bundle.css`. In the Rust app the same tokens are exposed as a `Theme` struct (`theme.surface_1`, `theme.accent`, …) that is generated from `tokens.json`.
