# OpenMode — Display modes per game (plan)

**Status:** 2026-12-08: steps B, P and R are built (CLI and engine; no window yet), not yet run on hardware. Picks M11 back up, narrowed to what you asked for: **change the monitor's resolution and scaling (aspect ratio, full-screen, no scaling, integer scaling) when you switch games** (for example Dota 2 → CS2). Colour enhancement is out of scope for now (§8).

The full monitors design is in [MONITORS-PLAN.md](MONITORS-PLAN.md) (on branch `m11-monitors`). This plan reuses it and changes the order: display modes ship first, on their own.

## 1. Where things stand

Built on `m11-monitors` (pushed, parked since 2026-12-01):

| Piece | State |
|---|---|
| `om-display` crate: CCD query, EDID, mode list, gamma read | done, read-only |
| `om displays` (CLI) | done |
| Monitors in the engine snapshot and IPC; display-event hotplug (`WM_DISPLAYCHANGE`, monitor arrival) | done, hidden in the tray and window |
| Stable keys: `display:GSM5C8C/405NTFA14219` (LG), `display:MSI3DB6/DB6H262301799` (MSI) | read; not yet checked across a reboot and replug |
| Spike S6, NVIDIA vibrance and hue | writes accepted and read back, **but no visible change**; unresolved |

Facts that make this simpler than the first plan assumed:
- **Both monitors are on the RTX 4070 Ti** (not the MSI on Intel). One GPU, one `SetDisplayConfig` call for the whole desk.
- The LG runs 1920 × 1080 @ **179.998 Hz**, which CCD reports exactly. The old `ChangeDisplaySettingsEx` API would round it to 179 or 180; CCD doesn't.
- No writes to a display have been made yet except the S6 vibrance test.

**Rebased 2026-12-08:** the five monitor commits from `m11-monitors` were cherry-picked onto `main` as branch **`m11-display-modes`**, leaving out the branch's old copies of the Razer code (the keyboard shipped in v0.5 from `main`). fmt, clippy and all tests pass. `m11-monitors` is kept as it was.

## 2. What a per-game display mode is good for (and when it isn't)

Dota 2 and CS2 both have their own resolution setting. What OpenMode adds depends on how you run them:

| How the game runs | Does the desktop mode matter? | What OpenMode does |
|---|---|---|
| **Exclusive full-screen**, resolution set in game | Mostly no: the game switches the mode itself and Windows puts it back on exit | Little to add. Possibly the **refresh rate**, if the game picks a different one than you want. |
| **Borderless / full-screen windowed** | **Yes:** the game renders at the desktop's resolution | Switches the desktop mode before the game, puts it back after. This is the main case. |
| **A lower resolution with a chosen scaling** (e.g. CS2 at 1280 × 960 full-screen stretched, with black bars, or integer-scaled) | **Yes:** needs the desktop at that resolution and the GPU's scaling set | Switches the resolution **and** the scaling together (§4). |
| Different monitor per game | Yes | Out of scope for now (primary monitor and layout are "later" in MONITORS-PLAN). |

So the first open question (§9) is which of these you use for each game.

## 3. When the switch happens

Changing the resolution under a game that's already full-screen can minimise it, lose its swap chain, or crash older games. Today's app rules fire on **foreground**, i.e. after the game has its window. Two ways to do it, both planned:

1. **A launcher: `om run <profile> -- <command>`** (recommended for games)
   - Applies the profile (mode included), starts the game, waits for it to exit, then restores the previous mode.
   - The mode is in place **before** the game creates its window, so nothing changes under it.
   - Used as a Steam launch option, e.g. for CS2: `"C:\Program Files\OpenMode\om.exe" run cs2 -- %command%`. Whether Steam on Windows accepts a wrapper before `%command%` is checked in spike S9; if it doesn't, a desktop shortcut to `om run cs2 -- steam://rungameid/730` does the same, with `om run` waiting for `cs2.exe` by name.
   - Works with the tray app running (it goes through IPC) and without it (it applies directly, like `om set`).
2. **App rules with "Also switch display mode"** (for alt-tabbing, or games launched elsewhere)
   - Off by default per rule, as MONITORS-PLAN §5 already decided.
   - Switches on the **first** foreground of the game's process only, then never again while it runs, and never while a full-screen window is in front unless the rule asks (the full-screen check already exists for the taskbar indicator).
   - Restores when the game's process exits (the exit wait already exists in `om-app/src/rules.rs`).

Mouse, headset and keyboard settings in the same profile keep switching on foreground as today; only the display part has these extra guards.

## 4. Design (narrowed from MONITORS-PLAN §3)

- **`DisplayMode` capability** in `om-core`, as designed: `Mode { width, height, refresh_mhz }`, `modes()`, `current()`. Refresh rides along with the resolution because Windows sets them together; a profile can leave it as "highest the monitor offers at this resolution".
- **Scaling**, the four choices from the NVIDIA panel's *Adjust desktop size and position*:

  | OpenMode name | NVIDIA panel | How it's set | Confidence |
  |---|---|---|---|
  | `aspect` | Aspect ratio | CCD `DISPLAYCONFIG_SCALING_ASPECTRATIOCENTEREDMAX` in the same `SetDisplayConfig` call | **confirmed** on the LG (S9 run 2: black bars) |
  | `fullscreen` | Full-screen (stretch) | CCD `DISPLAYCONFIG_SCALING_STRETCHED` | **confirmed** on the LG (S9 run 1: stretched) |
  | `none` | No scaling (centred, black borders) | CCD `DISPLAYCONFIG_SCALING_CENTERED` | likely (same path as the two above); not run yet |
  | `integer` | Integer scaling | **not in CCD.** NVIDIA-only (Turing and newer, so the 4070 Ti has it); through NVAPI's scaling setting (`NvAPI_DISP_SetDisplayConfig` / the `NV_SCALING` values), loaded at runtime like S6 | unknown; S9 finds the call and checks it |

  - **CCD always reads scaling back as identity** (S9), so OpenMode remembers the scaling it set (`cache.toml`) instead of reading it from Windows.
  - Switching only the desktop size and keeping the signal (the GPU scales) took ~40–50 ms in S9, with the LG staying at 179.998 Hz: no real mode change, so far less disruptive than the 0.5–2 s first assumed.
  - Scaling only matters when the resolution is below the monitor's native one (e.g. 1280 × 960 on the 1920 × 1080 LG). At native it's stored but has no visible effect.
  - **"Perform scaling on: GPU"** must be chosen in the NVIDIA panel for these to apply; with "Display" the monitor scales on its own and ignores them. S9 checks whether CCD/NVAPI can set that too; if not, the Monitor page says to set it once in the panel. OpenMode never changes it silently.
  - If integer scaling can't be set from outside the NVIDIA panel, it's dropped and the page says so, instead of guessing.
- **One `SetDisplayConfig` call for all monitors**, validated first (`SDC_VALIDATE`). Only modes the driver lists; refresh matched within ±0.5 Hz (`Mode::same_as`, already written).
- **A `display` thread** owned by the engine (amends DECISIONS #2): a mode switch blocks ~0.5–2 s and must not hold up mouse and headset I/O.
- **Temporary vs saved**
  - From `om run` and app rules: temporary (no `SDC_SAVE_TO_DATABASE`). Restored on game exit, on OpenMode exit, and after a crash on the next start (`display_changed` in `cache.toml`, like `buttons_changed`). A reboot also undoes it.
  - A hand-picked profile or a change on the Monitor page: saved, like Windows Settings.
- **Confirm or revert:** the first time a mode is used on a monitor, the window or CLI asks "Keep this display mode? Reverting in 15 s". Confirmed modes are remembered per monitor (`confirmed_modes` in `cache.toml`); after that, profiles and rules switch without asking. `om run` refuses an unconfirmed mode and says how to confirm it, rather than counting down while the game loads.
- **Profiles:** one optional line per monitor; old profiles stay valid.
  ```toml
  [devices."display:GSM5C8C/405NTFA14219"]
  name = "LG ULTRAGEAR"
  mode = { width = 1280, height = 960, refresh_mhz = 179998, scaling = "fullscreen" }   # aspect | fullscreen | none | integer
  ```
  "Save current settings" captures each connected monitor's mode. A mode the monitor no longer lists is skipped and reported, never replaced by the "closest" one.

## 5. UI (smallest useful version)

- **Monitor page, display panel only:** a resolution dropdown, the refresh rates for that resolution, a four-way scaling choice (Aspect ratio / Full-screen / No scaling / Integer; greyed out at native resolution), and the confirm-or-revert banner. Needs the dropdown component (also fixes the polling-rate list that wraps past 6 options).
- **Sidebar:** monitors appear with a monitor glyph (they're hidden today).
- **Profiles page:** monitors listed with the other devices; "mode" shown per monitor.
- **App rules:** an "Also switch display mode" checkbox per rule.
- **A "Copy Steam launch option" button** on a profile, which puts the `om run … -- %command%` line on the clipboard.

Designed on the canvas first, as with the other pages.

## 6. Steps

Each ends with something you can run. Hardware writes only with your OK, at a time you aren't gaming (see TESTING-DEVICES.md).

| # | What | Size | Done when |
|---|---|---|---|
| **0. Rebase** | ~~Rebase `m11-monitors` onto `main` (drop the old Razer copies, keep phase A and S6); new branch `m11-display-modes`.~~ Done 2026-12-08. Still to do, phase A's checks: keys survive a reboot and a replug; mode list compared with Windows Settings. | 1–2 days | CI green; both monitors keep their keys after a reboot |
| **S9. Write spike** | **Done 2026-12-08** for aspect and full-screen (both work through CCD, ~50 ms, signal kept). Still open: no scaling on screen, integer (NVAPI), Steam `%command%`. With your OK, on the LG only: `SetDisplayConfig` 1920 × 1080 → 1280 × 960 → back, once with each CCD scaling (aspect, full-screen, none). Measure the switch time and flicker; check the NVIDIA panel shows the same scaling afterwards. Find and try NVAPI integer scaling. Check whether "perform scaling on GPU" can be read and set. Check Steam's `%command%` wrapper on Windows with a harmless command. | 3–4 days | answers recorded in `docs/protocols/display.md` |
| **B. Mode and scaling writes** | **Built 2026-12-08, as desktop size + scaling only** (S9 showed the signal can stay, so no display thread, no saved modes and no confirm-or-revert are needed): `DisplayBackend::set_desktops` / `restore_layout`, one validated call, temporary only, crash repair and exit restore through `cache.toml`, hotplug, `om displays MONITOR desktop 1280x960 fullscreen`, `om displays restore`. Integer scaling is refused until NVAPI is done. Not yet run on hardware. Originally: `DisplayMode` set path on the display thread; one-call apply (resolution + CCD scaling); NVAPI integer scaling if S9 found it; validate; temporary vs saved; crash repair; hotplug. `om set <monitor> mode 1280x960@180 fullscreen` with confirm-or-revert in the terminal. Mock backend tests. | ~2 weeks | each of the four scalings matches what the NVIDIA panel shows; the revert on timeout works; killing OpenMode with a temporary mode is repaired on the next start |
| **P. Profiles** | **Built 2026-12-08:** `desktop = { width, height, scaling }` per monitor; an app rule's entry wins over the hand-picked profile's; no entry means Windows' layout; "save current" keeps what OpenMode set. Not yet run on hardware. Originally: `mode` in profile files; `apply_profile` does mice/headset/keyboard first, then all monitors in one call; "save current" includes modes. | 3–4 days | switching profiles from the tray changes DPI and the LG's mode together |
| **R. Launcher and rules** | **Built 2026-12-08:** `om run PROFILE -- COMMAND` (through the app like a rule, or monitors only without it; back on exit); `display = true` on an app rule (off by default; no checkbox in the window yet). Rules already switch once per process, so alt-tabbing doesn't switch again. Not yet run on hardware. Originally: `om run <profile> -- <command>`, restore on exit; "Also switch display mode" on app rules with the first-foreground and full-screen guards. | ~1 week | launching CS2 through `om run` comes up at the CS profile's mode, and quitting brings back the desktop mode; alt-tabbing never triggers a switch |
| **D. Window** | **Mostly built 2026-12-09:** monitors are listed under Devices in the sidebar (monitor glyph, desktop size as the caption). A monitor page has Resolution and Scaling dropdowns that edit the profile in force (saved to its file and applied at once), and a Now panel (desktop, refresh rate, output). The Profiles page lists a monitor's resolution like any device setting. App rules get a "Resolution: switches / stays" button. No launch-option button yet. Originally: Monitor page (display panel), dropdown, sidebar glyph, profiles page, rule checkbox, the launch-option button. | ~1–1.5 weeks | the pages match the canvas in both themes |

**Total:** about 5–6 weeks at your pace, versus 9–11 for the full M11, because colour is left out. Ships as **v0.6** once R and D are done; B and P alone are already usable from the CLI and tray.

## 7. Testing

- **Pure code:** mode matching (fractional refresh), scaling names ↔ CCD/NVAPI values, profile parsing with and without `mode` and `scaling`, the diff that decides whether a switch is needed.
- **Engine:** `MockDisplayBackend` with scripted modes, slow switches, failures and hotplug, on the explicit clock: one-call apply, confirm-or-revert timeout, temporary restore, crash repair, the rule guards.
- **Hardware:** a new "Monitors" section in TESTING-DEVICES.md, done by you step by step; the ROADMAP matrix gets both monitors.

## 8. Colour enhancement: out of scope for now

S6's writes were accepted and read back but changed nothing on screen. Likely causes, to look at when colour comes back:
- The NVIDIA panel's "Use NVIDIA settings" mode re-applying its own values over ours.
- `SetDVCLevelEx` needing a different output id than `0` for the LG's connector.

Brightness, contrast, gamma, vibrance and hue all wait until after this plan ships.

## 9. Open questions

1. ~~For Dota 2 and CS2: exclusive full-screen or borderless? Which resolution and scaling?~~ **Answered 2026-12-08:** both borderless. Dota 2 at native (1920 × 1080, the desktop as it is: no switch). **CS2 at a lower resolution**, so the CS2 profile switches the LG's desktop to that resolution and scaling before launch and back after. That is the main case in §2 and the S9 test case. **CS2: 1280 × 960, Full-screen (4:3 stretched)**, refresh as high as the LG offers at that resolution (checked in S9).
2. Is the **LG** the gaming monitor, and should the MSI stay untouched in game profiles?
3. Launcher (`om run` as a Steam launch option) as the main way, app rules as the backup: OK?
4. Is **"Perform scaling on: GPU"** already chosen in your NVIDIA panel for the LG? (The scaling choices only apply with GPU scaling.)

## 10. Decisions to record once agreed

- Display modes and scaling ship before colour (M11 split into M11a modes + scaling, M11b colour).
- Scaling: CCD for aspect / full-screen / none; NVAPI (loaded at runtime) for integer, or not offered.
- Mode switches for games happen before launch (`om run`) or on first foreground only, never under a running full-screen game.
- Temporary modes for games, saved modes for hand-picked profiles; crash repair through `cache.toml`.
- Display work on its own thread (amends #2).
