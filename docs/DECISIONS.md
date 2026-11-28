# Decision log

These are short architecture decision records. Add a new entry instead of editing an old one. Mark a replaced entry as **Superseded by #N**.

---

### #1 Rust + GPUI, Windows first — *accepted, 2026-11-28*
- **Context:** We need a native, fast app with low memory use and a modern UI.
- **Decision:** Rust for everything. GPUI for the window. A plain Win32 tray on its own thread.
- **Consequences:** GPUI on Windows is still young, so the S2 spike has to confirm idle RAM and tray coexistence. If it fails, the fallback is to keep the engine and tray and swap the window toolkit (Slint or egui). The engine doesn't depend on the UI, so nothing else changes.

### #2 One engine worker thread, no async runtime — *accepted*
- **Context:** HID devices need serialized request/reply traffic. Polling and control must never interleave.
- **Decision:** A single thread owns all endpoints. `crossbeam-channel` carries commands, events and input reports.
- **Consequences:** No locks, and a small binary. A slow device can't block another device for long, because each read has a 250 ms timeout. If that ever becomes a problem, we move to one thread per endpoint with the same API.

### #3 Capability model with generic settings — *accepted*
- **Decision:** Devices expose typed capabilities through accessors that default to `None`, plus a `SettingDesc` list for scalar knobs.
- **Consequences:** New devices and settings need no UI code. Complex controls (DPI, buttons, lighting) still get hand-made panels.

### #4 Pure codec crate — *accepted*
- **Decision:** `op-protocols` does no I/O and has no OS dependencies.
- **Consequences:** Codecs are tested on captured bytes and can be fuzzed, and they could be reused (WASM, Linux) later.

### #5 Re-implement protocol facts, copy no code — *accepted*
- **Context:** The reference projects are GPL-3.0 (wireless-battery, HeadsetControl), GPL-2.0 (Solaar) and AGPL-3.0 (OpenMouse).
- **Decision:** We read them for byte layouts and IDs only, write our own code, and credit them in `docs/ARCHITECTURE.md` §8.

### #6 License — *open*
- **Options:**
  - MIT OR Apache-2.0: the most permissive, and the Rust convention.
  - GPL-3.0: keeps forks open, and matches the ecosystem.
- **Needs:** your decision before the first public commit.

### #7 Design tokens are the theme source — *accepted*
- **Decision:** `docs/design/system/tokens.json` (mirrored from the design-system artifact) generates the Rust `Theme` at build time.
- **Consequences:** Design changes flow into the app by updating one file.
