# Adding a device

Pick the first case that fits.

## A. A new product on a protocol we already support
For example, a new Logitech Lightspeed receiver or a HID++ mouse that isn't listed yet.

1. Run `op probe` and find the interface: VID, PID, usage page, usage and report lengths.
2. Add the PID to the driver's `HidMatch` table in `op-devices/src/logitech/mod.rs`.
3. Run `op read`. HID++ features are discovered at runtime, so DPI, battery and the rest just appear.
4. Add a row to the hardware matrix in `docs/ROADMAP.md` and set the device's `support` level.

## B. A sibling device with different bytes
For example, another HyperX headset.

1. Run `op probe` to find the vendor interface. Then run `op desc "#<row>"` to see which report ids it accepts and sends. A request whose first byte isn't a declared output id fails with Windows error 87.
2. Run `op sniff <path>` while the vendor app changes each setting, one at a time. Note the request and reply bytes. Use `OP_TRACE=1 op read` to record our own traffic as a fixture.
3. Add a `const HyperxSpec { … }` with the battery, charging and link queries and a `settings` list.
4. Put the captured frames in `tests/fixtures/<device>/` and add parser tests.
5. Document the bytes in `docs/protocols/<vendor>.md`.

## C. A new vendor protocol
1. `op-protocols/src/<vendor>/`: pure encode/decode functions and their tests. No I/O.
2. `op-devices/src/<vendor>/`: implement `Driver` (with `matches` and `open`) and `Endpoint`. Then map the protocol features to capabilities: `battery()`, `dpi()`, `settings()`, …
3. Add one line to `DRIVERS` in `op-devices/src/registry.rs`.
4. Write a protocol doc in `docs/protocols/`, add fixtures, and add a hardware matrix row.

## D. A new kind of control
For example, haptics or an equalizer.

1. Add a trait in `op-core::capability` and a default-`None` accessor on `Device`.
2. Add a `Command` variant in the engine if it isn't a plain setting.
3. Design the panel in the design system first, then build it in `op-app/src/ui/`.

## Rules
- Never implement firmware update or DFU.
- Every write must be read back. If a setting is write-only, mark it so.
- A new device starts as `Untested` until someone with the hardware confirms each feature.
- Copy protocol facts, not code, from GPL/AGPL projects (see DECISIONS #5).
