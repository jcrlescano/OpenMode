# Adding a device

Pick the first case that fits.

## A. A new product on a protocol we already support
For example, a new Logitech Lightspeed receiver or a HID++ mouse that isn't listed yet.

1. Run `om probe` and find the interface: VID, PID, usage page, usage and report lengths.
2. Add the PID to the driver's `HidMatch` table in `om-devices/src/logitech/mod.rs`.
3. Run `om read`. HID++ features are discovered at runtime, so DPI, battery and the rest just appear.
4. Add a row to the hardware matrix in `docs/ROADMAP.md` and set the device's `support` level.

## B. A sibling device with different bytes
For example, another HyperX headset.

1. Run `om probe` to find the vendor interface. Then run `om desc "#<row>"` to see which report ids it accepts and sends. A request whose first byte isn't a declared output id fails with Windows error 87.
2. Run `om sniff <path>` while the vendor app changes each setting, one at a time. Note the request and reply bytes. Use `OP_TRACE=1 om read` to record our own traffic as a fixture.
3. Add a `const HyperxSpec { … }` with the battery, charging and link queries and a `settings` list.
4. Put the captured frames in `tests/fixtures/<device>/` and add parser tests.
5. Document the bytes in `docs/protocols/<vendor>.md`.

## C. A new vendor protocol
1. `om-protocols/src/<vendor>/`: pure encode/decode functions and their tests. No I/O.
2. `om-devices/src/<vendor>/`: implement `Driver` (with `matches` and `open`) and `Endpoint`. Then map the protocol features to capabilities: `battery()`, `dpi()`, `settings()`, …
3. Add one line to `DRIVERS` in `om-devices/src/lib.rs`.
4. Write a protocol doc in `docs/protocols/`, add fixtures, and add a hardware matrix row.

The Razer keyboard driver is the newest example of C ([protocols/razer.md](protocols/razer.md)):
- Its protocol uses **feature reports** (`Transport::send_feature` / `get_feature`) instead of output and input reports.
- The control channel may sit in a collection that `om desc` doesn't show (its reconstructed descriptor drops the feature item), so ask Windows with `HidP_GetCaps` for each collection's feature-report length.
- A sibling Razer keyboard is one `KeyboardSpec` in `om-protocols/src/razer.rs` once its PID, control collection and transaction id are confirmed.

## D. A new kind of control
For example, haptics or an equalizer.

1. Add a trait in `om-core::capability` and a default-`None` accessor on `Device`.
2. Add a `Command` variant in the engine if it isn't a plain setting.
3. Design the panel in the design system first, then build it in `om-app/src/window/`. [UI-DESIGN.md §4d](UI-DESIGN.md#4d-adding-to-the-ui) lists every place to touch (the `DeviceDto` field, the panel, its order on the page).

A plain on/off, number, choice or colour setting needs none of this: describe it with a `SettingDesc` in the driver and the window draws it (UI-DESIGN §4). If it only matters for some values of another setting (a colour that only some effects use), give it a `depends_on`.

## Rules
- Never implement firmware update or DFU.
- Every write must be read back. If a setting is write-only, mark it so.
- A new device starts as `Untested` until someone with the hardware confirms each feature.
- Copy protocol facts, not code, from GPL/AGPL projects (see DECISIONS #5).
