# Testing a device

OpenMode supports more devices than its maintainers own. Those devices work from public protocol facts and are marked **Untested** until someone with the hardware tries them. If you own one, you can help: a test takes about 15 minutes, and most of it only reads from the device.

This page is the whole process: what to run, what to look for, and how your result turns a device into **Verified**.

## Status levels

| Status | Meaning |
|---|---|
| ✅ **Verified** | Every listed feature was checked on real hardware. The app writes without asking. |
| 🟡 **Partly verified** | Some features were checked; the others are listed as untested. |
| ⚪ **Untested** | Built from public protocol facts only. The app doesn't ask before writing (only the equalizer on an unconfirmed headset asks once per session). |
| ➖ **Not available** | The device doesn't have this feature. |

The current status of every device is in the [README](../README.md#supported-devices). The detailed record (which PIDs, which features, who checked them) is the hardware matrix in [ROADMAP.md](ROADMAP.md#test-hardware-matrix).

## Who can test

Anyone with a device that is ⚪ or 🟡 in the README, or a device that isn't listed but is from a supported family (any Logitech HID++ 2.0 mouse, or a HyperX wireless headset). You don't need to write code.

## Before you start

1. **Get the tools.** Download `OpenMode-vX.Y.Z-windows-x64.zip` from the [latest release](https://github.com/jcrlescano/OpenMode/releases/latest) and unzip it. It contains `OpenMode.exe` (the app) and `om.exe` (the command-line tool used below). Open PowerShell in that folder and run commands as `.\om.exe …`.
2. **Quit the vendor app** (G HUB, NGENUITY, …) from its tray icon, and check Task Manager that it's gone (for G HUB: `lghub_agent.exe`). Vendor apps re-apply their own values and would spoil the test.
3. **Quit OpenMode** if it's running (tray icon → Exit). The `om` steps talk to the device directly.
4. **Charge the device** a bit and keep it close to its receiver.

### Safety

- Steps 1–3 below only **read** from the device.
- Step 4 changes one setting at a time, reads it back, and you put it back yourself. Write down every value from step 3 first.
- OpenMode never writes firmware and never writes a mouse's onboard memory. Nothing in this test can brick a device.
- If something looks wrong, stop and report what you saw. That is a useful result too.

## The test

### 1. Is it found? (read-only)

```powershell
.\om.exe probe
```

Find your device: note its **VID:PID** (e.g. `046D:C547`) and the interfaces listed under it. If it isn't there, run `.\om.exe probe --all` and include that output in your report.

### 2. Monitoring (read-only)

```powershell
.\om.exe read
```

- Your device is listed with its name, battery %, charging state and connection.
- **Compare the battery % with the vendor app** (or the device's own indicator). Within a few % is a pass.
- Plug in the charger and run it again: the state should say charging.
- Switch the device off and run it again: it should say asleep or disconnected, not an error.

### 3. Settings (read-only)

```powershell
.\om.exe get
```

- Every setting your device has is listed with its current value. **Write these values down**: you'll restore them in step 4.
- Compare them with the vendor app.
- Logitech only: also run `.\om.exe features` and keep the output.

### 4. Changing settings (writes)

For each setting from step 3, one at a time:

```powershell
.\om.exe set "<device>" <setting> <new value>
```

- It prints `old -> new (read back from the device)`. A matching read-back is a pass for the write.
- **Check the device really changed:** by feel (DPI), by ear (sidetone, voice prompts), with the device's light, or in the vendor app.
- Set it back to the value you wrote down.

`<device>` can be any part of the name, e.g. `"G502"` or `Cloud`.

Logitech mice:
- DPI and polling rate need host mode first: `.\om.exe set "<device>" host_mode on`. Turn it off at the end (`host_mode off`); the mouse goes back to its stored values.
- Buttons: `.\om.exe buttons "<device>"` lists them; `.\om.exe buttons "<device>" set 4 5` makes back act as forward; `.\om.exe buttons "<device>" reset` puts everything back.
- Lighting, if it has any: `.\om.exe lighting "<device>"` lists zones; `.\om.exe lighting "<device>" 0 static FF0000` turns zone 0 red. Put it back afterwards.

Keyboards (Razer):
- A wired keyboard has no battery: in step 2 it shows `-` for battery, which is a pass.
- Quit Razer Synapse first, or it puts its own lighting back.
- Lighting: `.\om.exe set "<device>" lighting.effect static`, then `lighting.color red` (or `#1F2AFF`) and `lighting.brightness 50`. Check the keyboard's light.
- Game mode: `.\om.exe set "<device>" game_mode on`, then press the Windows key: Start should stay closed. Set it `off` again.
- Unplug and replug the keyboard, then run `.\om.exe get "<device>"`. Note whether the lighting stayed as you set it.

### 5. The app

Start `OpenMode.exe` and open the window (double-click the tray icon):
- The device appears in the sidebar with the right battery. A device without a battery, such as a wired keyboard, appears only in the window, not in the tray or on the taskbar.
- Its page shows the same values as `om get`.
- Change one setting from the page and check it on the device.

### 6. Record a trace

This gives maintainers the exact bytes, so the device can be covered by tests:

```powershell
$env:OP_TRACE = "1"; .\om.exe read *> trace.txt; .\om.exe get *>> trace.txt; Remove-Item Env:OP_TRACE
```

Open `trace.txt` and **replace any serial number with zeros** before attaching it. Lines from `om probe` include the serial; the trace may too.

## Report your result

Open a **[Device test report](https://github.com/jcrlescano/OpenMode/issues/new?template=device-test.yml)** issue. The form asks for:
- the device, its VID:PID and connection, and its firmware version if the vendor app shows it
- the OpenMode version you used
- the output of steps 1–3
- a pass / fail / not available for each feature
- the trace from step 6, attached as a file

Partial results are welcome: "battery works, sidetone didn't change anything" is exactly the kind of report that gets bugs fixed.

## What happens next (maintainers)

1. **Review** the report and the trace. Ask follow-up questions on the issue if a result is unclear.
2. **Fix** anything that failed, if the trace shows why. The reporter is asked to re-test the fix from the CI build (each PR's **Artifacts** has an installer).
3. **Add the trace** as a fixture in `tests/fixtures/<vendor>/<device>-<pid>-read.txt`, with a test that replays it.
4. **Mark it verified** in code, only for the PIDs and features that passed:
   - Logitech: add the PID to `VERIFIED_PIDS` in `crates/om-devices/src/logitech/mod.rs`.
   - HyperX: set `confirmed: true` on the device's spec in `crates/om-protocols/src/hyperx.rs`.
5. **Update the docs:** the README's supported-devices table and the hardware matrix in [ROADMAP.md](ROADMAP.md#test-hardware-matrix), crediting the tester (by GitHub name, if they agree).
6. **Close the issue** with a link to the PR.

A device is marked ✅ only when every feature it has passed. Otherwise it's 🟡, and the README says which features are still untested.
