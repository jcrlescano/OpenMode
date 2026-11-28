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

### #8 GPUI window in a short-lived child process — *proposed, 2026-11-28*
- **Context:** Spike S2 ([spikes/S2.md](spikes/S2.md)) found three things about gpui 0.2.2 on Windows. It quits when its last window closes. With no window it already holds ~58 MB working set. And it neither frees that memory nor starts again cleanly inside the same process. The tray alone is ~10–12 MB.
- **Proposal:** the main process holds the tray and the engine. "Open" starts `open-peripherals.exe --window` as a child process, which talks to the engine over the `Command`/`Event` API through a named pipe. Closing the window ends the child, and its memory goes with it.
- **Consequences:** the named-pipe IPC from ARCHITECTURE §4 has to exist by M7, for the window only. The < 15 MB idle target holds for the main process. The window has its own budget while it's open (~60–75 MB).
- **Needs:** your decision. It amends #1 and affects M4/M7.
