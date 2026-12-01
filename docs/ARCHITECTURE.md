# OpenMode — Architecture

OpenMode is one lightweight native app for two jobs:
1. **Monitor** wireless peripherals: battery and connection, in the tray.
2. **Control** them: DPI, polling rate, buttons, lighting, profiles, and headset sidetone, auto-off, mic and so on. The aim is to replace vendor apps (G HUB, NGENUITY), the way [OpenMouse](https://github.com/OpenMouse-Project) does in the browser.

It has to stay fast and small, and adding a device, a protocol or a whole new kind of control has to be cheap.

---

## 1. Layers

```
┌────────────────────────────── om-app (binary) ──────────────────────────────┐
│ Tray + flyout (Win32)   Toasts   Autostart   ◀─pipe─▶ GPUI window process   │
└───────────────▲──────────────────────────────┬──────────────────────────────┘
        Event (Arc<Snapshot>)            Command + reply
┌───────────────┴──────────────────────────────▼──────────────────────────────┐
│ om-engine   Worker thread: owns every device, serialises all I/O            │
│             Scheduler · Hotplug · State store · Profiles · App-switch rules │
└──────────────────────────────────────┬──────────────────────────────────────┘
                                       │ DRIVERS registry
┌──────────────────────────────────────▼──────────────────────────────────────┐
│ om-devices  Drivers: logitech::HIDPP, hyperx::HYPERX, razer::RAZER, ...       │
│             Turn protocol features into Capabilities                        │
├─────────────────────────────────────────────────────────────────────────────┤
│ om-protocols  Pure codecs: no I/O, no OS. Encode request → bytes,           │
│               decode bytes → typed value. 100% unit-testable.               │
├─────────────────────────────────────────────────────────────────────────────┤
│ om-hid       trait Transport · hidapi (windows-native) · MockTransport      │
├─────────────────────────────────────────────────────────────────────────────┤
│ om-core      DeviceInfo, Capability traits, Setting schema, Value, Error    │
└─────────────────────────────────────────────────────────────────────────────┘
          om-cli: `om probe | read | get | set | sniff` (dev tool, no UI)
```

The rule: **lower layers never know about higher ones.**
- `om-protocols` has no dependencies beyond `om-core`, so it can be fuzzed, tested and reused, and could even target WASM later.
- Only `om-app` depends on GPUI.

### Workspace

```
OpenMode/
├─ Cargo.toml                # [workspace]
├─ crates/
│  ├─ om-core/
│  ├─ om-hid/
│  ├─ om-protocols/          # hidpp/, hyperx/, ...
│  ├─ om-devices/            # logitech/, hyperx/, registry.rs
│  ├─ om-engine/
│  ├─ om-cli/
│  └─ om-app/
├─ docs/                     # all docs, plans, designs
└─ tests/fixtures/           # captured byte frames per device
```

---

## 2. Device model: capabilities

A device is **a set of capabilities**, found at runtime. A Logitech mouse might have Battery + Dpi + ReportRate + Buttons + Lighting. A HyperX headset might have Battery + Sidetone + AutoOff. The UI, the profiles and the CLI all work on capabilities and never on vendors.

There are two kinds of capability.

### 2a. Typed capabilities (complex, structured)

```rust
pub trait Device {
    fn info(&self) -> &DeviceInfo;                     // key, name, kind, vendor, verified-level

    // Each returns None by default. A driver overrides only what the device supports.
    fn battery(&mut self)  -> Option<&mut dyn Battery>  { None }
    fn dpi(&mut self)      -> Option<&mut dyn Dpi>      { None }  // stages, current stage, min/max/step
    fn buttons(&mut self)  -> Option<&mut dyn Buttons>  { None }  // list controls, remap, reset
    fn lighting(&mut self) -> Option<&mut dyn Lighting> { None }  // zones + effects
    fn profiles(&mut self) -> Option<&mut dyn OnboardProfiles> { None }

    // Generic knobs, see 2b
    fn settings(&mut self) -> Option<&mut dyn Settings> { None }
}

pub trait Battery { fn read(&mut self) -> Result<Reading>; }
pub trait Dpi {
    fn caps(&self) -> DpiCaps;                       // range, step, max stages
    fn get(&mut self) -> Result<DpiState>;           // stages + active stage
    fn set(&mut self, s: &DpiState) -> Result<()>;
}
```

**To add a new kind of control** (for example `Haptics` or `Equalizer`), add a trait and one default-`None` accessor. **No existing driver changes.**

### 2b. Generic settings (the long tail)

Most knobs are a single scalar: polling rate, lift-off distance, debounce, sidetone on/off and level, auto-off minutes, mic mute, voice prompts, angle snapping, and so on. Instead of a trait for each, a driver *describes* them:

```rust
pub struct SettingDesc {
    pub id: SettingId,                 // stable string, e.g. "report_rate", "sidetone.level"
    pub label: &'static str,
    pub group: Group,                  // Performance | Audio | Power | Lighting | ...
    pub kind: SettingKind,
    pub write_only: bool,              // the device can't report it back
    pub untested: bool,                // ask before the first write
    pub depends_on: Option<DependsOn>, // only matters while another setting has
                                       // certain values (a colour under some effects)
}
pub enum SettingKind {
    Toggle,
    Range  { min: i32, max: i32, step: i32, unit: Unit },
    Choice (&'static [(i32, &'static str)]),     // e.g. [(1000,"1000 Hz"), (500,"500 Hz"), ...]
    Color  { presets: &'static [(i32, &'static str)] }, // any 0xRRGGBB; presets are swatches
}
pub enum Value { Bool(bool), Int(i32) }

pub trait Settings {
    fn describe(&self) -> &[SettingDesc];
    fn get(&mut self, id: &SettingId) -> Result<Value>;
    fn set(&mut self, id: &SettingId, v: Value) -> Result<()>;
}
```

- **The UI draws these on its own:** a toggle, a slider, a segmented control or a colour picker, grouped. A new headset setting needs *zero* UI code. A setting with `depends_on` is greyed out, with its hint, while the other setting doesn't call for it.
- **Keyboard lighting is settings, not the `Lighting` capability.** The Razer driver exposes effect, colour and brightness as settings, so profiles store them and the engine applies them again on connect with no lighting-specific code. It also implements `Lighting` for `om lighting`.
- **Profiles store them as `id = value`,** so they work the same for every device.
- **Well-known ids** (`report_rate`, `lift_off`, `sidetone.level`, `auto_off.minutes`, ...) live in `om-core::ids`. That way the same knob looks and behaves the same across vendors.

### 2c. Support level

Every `DeviceInfo` has `support: Verified | Untested | ReadOnly`, the same idea OpenMouse uses. Writes to `Untested` devices ask the user to confirm once.

---

## 3. Drivers and endpoints (the extension point)

```rust
pub struct HidMatch { vid: u16, pids: &'static [u16], usage_page: u16, usage: u16, min_report_len: u16 }

pub trait Driver: Sync {
    fn name(&self) -> &'static str;
    fn matches(&self) -> &'static [HidMatch];
    fn open(&self, t: Box<dyn Transport>, info: &HidInfo) -> Result<Box<dyn Endpoint>>;
}

/// One open HID interface. A receiver is one endpoint holding several devices.
pub trait Endpoint {
    fn devices(&mut self) -> &mut [Box<dyn Device>];   // re-enumerated on pairing/connection events
    fn on_input(&mut self, report: &[u8]) -> Vec<DeviceEvent>; // push: battery changed, connected, DPI button pressed...
}

pub static DRIVERS: &[&dyn Driver] = &[&logitech::HIDPP, &hyperx::HYPERX, &razer::RAZER /* add here */];
```

Devices on the same receiver share the endpoint's transport through `Rc<RefCell<…>>`. This is safe because everything runs on the single engine worker thread, so nothing needs `Send` or locks.

### How to add things

| You want to add | You touch |
|---|---|
| A new product on a known protocol (new Logitech receiver, new HID++ mouse) | One PID in a match table. Features are discovered at runtime. |
| A sibling device with different bytes (another HyperX headset) | One `const HyperxSpec { … }` |
| A new vendor protocol | `om-protocols/foo/` (codec) + `om-devices/foo/` (driver) + one line in `DRIVERS` |
| A new kind of control | One trait in `om-core` + a default accessor on `Device` + one UI panel |
| A new scalar knob | Nothing structural: add a `SettingDesc` in the driver |

Discovery tools: `om probe` lists HID interfaces, and `om sniff <path>` dumps reports. Use them while G HUB or NGENUITY makes a change, to capture the bytes for a new device.

---

## 4. Engine

- **One worker thread** owns every endpoint. That gives us no locks and no async runtime, and it means monitoring and control can never send interleaved bytes to a device.
- Event sources, multiplexed with `crossbeam_channel::select!`:
  - `Command` from the UI or CLI. Commands have priority over polls.
  - Hotplug wake-ups (`RegisterDeviceNotification`, GUID_DEVINTERFACE_HID).
  - Input reports from a per-endpoint reader. The reader blocks on `read_timeout` and forwards to the worker through a channel. Replies to our own requests are routed back by matching the HID++ software id or the request echo.
  - Feature-report protocols (Razer) don't use the reader: `Transport::send_feature` sends the request and `get_feature` reads its answer right away. A Razer keyboard's control collection is a "mouse" collection that Windows holds exclusively, so it is opened with no access rights, which is enough for feature reports; its reader fails at once and asks for one rescan, which keeps the endpoint.
    - *As built (M3):* one small reader thread per HID collection, each with **its own handle**. Windows gives every open handle a copy of each input report, so the readers never steal replies from the worker's handles. The worker drains its handles before each request, so stale pushes are never taken for the answer. A Logitech receiver gets two readers (`FF00:0001` and `FF00:0002`).
    - Hotplug events are debounced for 300 ms, then trigger a single re-enumeration.
    - The logic is in `om-engine/src/core.rs`, with no threads and an explicit clock, so it is tested with `MockTransport`. The threads are in `worker.rs` and `hotplug.rs`.
  - The poll timer (default 60 s, with per-device backoff when a device is asleep).
- The commands:

```rust
enum Command {
    Refresh,
    Get      { dev: DeviceKey, id: SettingId,          reply: Reply<Value> },
    Set      { dev: DeviceKey, id: SettingId, v: Value, reply: Reply<()> },
    SetDpi   { dev: DeviceKey, state: DpiState,         reply: Reply<()> },
    Remap    { dev: DeviceKey, control: u16, action: Action, reply: Reply<()> },
    ApplyProfile { dev: DeviceKey, profile: ProfileId,  reply: Reply<()> },
}
```

- **Writes are verified:** after a `set`, the value is read back and the snapshot is updated from the device, not from what we asked for.
- **State store:** `HashMap<DeviceKey, DeviceState>`. It holds battery, connection, and the last-known values of every capability. After each change the worker publishes an `Arc<Snapshot>` (generation-numbered). The UI redraws only on new generations.
- **Caching:** HID++ feature indexes, device names and capability descriptions are discovered once per connection and cached on disk by serial or unit-id. A reconnect costs a single round trip.

### Profiles and app switching

- **Host profiles** are TOML files under `%APPDATA%\OpenMode\profiles\`. Each holds per-device `SettingId = Value` entries, plus DPI stages, button maps and lighting. A profile is applied when the device connects or when you pick it.
- **Onboard profiles** (Logitech 0x8100) are shown through `OnboardProfiles`, so the user can choose "host mode" (we apply the settings) or "onboard mode" (the mouse's own memory).
- **App rules** switch profiles when a given app is in the foreground. This uses `SetWinEventHook(EVENT_SYSTEM_FOREGROUND)`, which is push-based and costs nothing while idle. It's off by default.

### Buttons and DPI stages

- **Set on the device page; profiles only save them.** Each mouse's setup (button bindings and DPI stages) lives in the engine (`om-engine::bindings`), is kept in `cache.toml`, and is applied on every connect in host mode. "Save current settings" copies it into a profile, and "Use this profile" restores it.
- **One `Binding` per button:**
  - Default, another mouse button, or off: done by the mouse itself (0x8110 mapping, or 0x1B04 where the mouse has it).
  - A key or shortcut, a media key, or a DPI action (stages, up, down, shift): the button is diverted, and OpenMode sends the action. Keys go out with `SendInput` (virtual key + scan code) and are held as long as the button is; DPI goes through 0x2202.
- **No input hook.** Only a diverted button's own HID++ report reaches OpenMode, about 1–5 ms after the press. Every other button and all mouse movement go straight to Windows. A few anti-cheats ignore injected keys; the page says so.
- **Undo:** only buttons OpenMode changed are touched. They are given back on exit, and on start or connect a mapping left changed after a crash is repaired (`buttons_changed` in `cache.toml`).
- **File format:** `buttons = { "4" = { keys = "Ctrl+C" }, "5" = { dpi = "stages" }, "3" = "off" }`. A bare number means "acts as button N".

### Process model

There are **two processes** (DECISIONS #8):
- **The main process** is always running. It holds the engine, the tray icon and the native tray flyout, at ~10–12 MB.
- **The window process** (`OpenMode.exe --window`, GPUI) runs only while the control window is open. It's started on demand and talks to the engine over a named pipe (`\\.\pipe\OpenMode`) using the `Command`/`Event` API, which is plain serde data. Closing the window ends the process, and all of its memory goes with it.

GPUI can't keep running with zero windows on Windows (gpui 0.2.2 posts `WM_QUIT` when its last window closes), it already holds ~58 MB with no window open, and it neither frees that memory nor starts cleanly a second time in the same process. So this split is what keeps the app light. The same pipe lets `om-cli` and other tools talk to the running app later instead of fighting it for the device.

---

## 5. UI (`om-app`)

- **Tray (always on):** a Win32 message loop on its own thread. The icon is drawn with `tiny-skia` and cached. The tooltip shows every battery, and the menu has quick switches for profiles and DPI.
- **The tray side is for batteries** (DECISIONS #12): the tray icon, tooltip, flyout and taskbar indicator take the snapshot without devices that have no battery (`model::battery_devices`), such as a wired keyboard. Those only have their page in the control window.
- **Tray flyout (main process, native):** a Win32 popup drawn with `tiny-skia` from the design tokens. It opens instantly and shows batteries plus quick switches. It's the everyday surface.
- **Control window (GPUI, in its own process, opened on demand):**
  - A sidebar with the devices (battery and connection state).
  - A main area with **one panel per capability.** There is no per-device UI code: the driver says what the device can do (capability accessors and `SettingDesc` lists), the engine sends that as a `DeviceDto`, and the window adds a panel for each part present. Battery, DPI and buttons have hand-made panels; generic settings are drawn from `SettingDesc` by group. The full path, the panel order and how to extend it: [UI-DESIGN.md §4](UI-DESIGN.md#4-how-each-device-gets-its-page).
  - Profiles editor and app rules.
  - App settings: theme, battery alert thresholds, taskbar indicator, autostart.

  Closing the window ends its process, so no GPU surface or GPUI memory stays alive while idle. If we want ready-made widgets, `gpui-component` provides them.
- **Toasts:** low battery (once per discharge), device connected, profile switched (optional). They are shell balloon notifications from the tray icon.
- **As built (M4):**
  - `om-app/src/app.rs`: the UI thread (hidden tray window, menu, flyout window).
  - `model.rs`: what to show, pure and tested.
  - `icon.rs` and `flyout.rs`: tiny-skia drawing; the flyout text is GDI.
  - `theme.rs`: generated from the tokens.
  - A bridge thread forwards engine snapshots with `PostMessage`, so the UI thread never polls.

---

## 6. Performance budget

| Item | Target |
|---|---|
| Idle CPU | ~0%: everything is event-driven, plus one tiny poll per device per minute |
| Idle RAM (window closed) | < 15 MB for the main process (measured: 2.3 MB private, 18 MB working set including shared system DLLs) |
| Control window | ~60–80 MB in its own process while open, 0 after closing. Opens in < 1 s (measured ~0.66 s) |
| Tray flyout | opens in < 100 ms (native, no GPU) |
| A steady-state battery poll | 1 HID round trip (cached feature index) |
| Setting a value | < 50 ms including the read-back |
| Startup to tray icon | < 150 ms (cached device info, so no blocking discovery) |

Release profile: `lto = "fat"`, `codegen-units = 1`, `panic = "abort"`, `strip = true`, plus `windows_subsystem = "windows"`.

---

## 7. Safety rules

- **Never write firmware.** Firmware update and DFU features are not implemented.
- Writes to onboard memory (0x8100 profile sectors) go through a full read → modify → CRC → write → verify cycle. They are only enabled per device once a capture has been checked.
- Every write goes through the engine (one serialised path), and every write is logged when debug logging is on.
- Remaps are undoable: a factory "reset controls" is always available.
- Other software can talk to the device at the same time (G HUB, NGENUITY, OpenMouse Bridge). We use our own HID++ software id and ignore replies that aren't ours. If a conflict is detected, the UI says so.

---

## 8. Testing

- **Codecs:** pure functions in `om-protocols`, tested on captured frames in `tests/fixtures/<device>/`.
- **Drivers:** `MockTransport` replays request → reply scripts. That covers discovery, sleeping devices, error replies and write verification.
- **Engine:** `om-engine/src/core.rs` has no threads and an explicit clock, so it is tested with mock devices.
- **End-to-end:** `om` (the developer CLI) and the app against real hardware. A device is `Untested` until someone with it confirms each feature; the hardware matrix in [ROADMAP.md](ROADMAP.md) records what has been.

---

## 9. References (protocol facts only; no code copied)

| Project | Use | License |
|---|---|---|
| cngksy/wireless-battery | battery bytes, receiver PIDs | GPL-3.0 |
| OpenMouse-Project/mouse-protocol | HID++ control features, device catalogs | AGPL-3.0 |
| Solaar | HID++ 1.0/2.0 features (most complete reference); M9: 0x1B04 controls, 0x8070/0x8071 effects, 0x8100 memory layout | GPL-2.0 |
| libratbag | HID++ 2.0 onboard profiles, DPI, LEDs | MIT |
| HeadsetControl | HyperX and other headset commands | GPL-3.0 |
| LennardKittner/HyperHeadset | HyperX Cloud III S Wireless command set (battery, charging, link, settings) | MIT |
| GuacamoleGH/HyperX-Battery-Tray | Cloud III S battery query and reply layout | MIT |
| OpenRazer | Razer 90-byte report layout, checksum, transaction ids, command classes (device info, LED state, extended lighting effects and brightness) | GPL-2.0 |

Because we only re-implement documented byte layouts, we're free to pick our own license. OpenMode is GPL-3.0-or-later (DECISIONS #6).
