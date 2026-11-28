# Hardware checks to run at the end

The code for these is built and unit-tested against recorded or documented bytes, but the behaviour on your devices is not confirmed yet. You chose to run them once the project is complete (2026-11-28). Run each command from `E:\GitHub\open-peripherals`. Every write command prints `old -> new (read back from the device)`, and every pair restores your value.

**Before a write:** run `op get` first, note the values, and close G HUB and NGENUITY so they don't fight the change.

## M4: tray app
- [ ] Leave `open-peripherals.exe` running for a full day. The tray icon, the taskbar indicator and the flyout should keep showing the right batteries, with no crash. A crash would leave `%APPDATA%\open-peripherals\crash.log`.
- [ ] Notification: set `low_battery_percent = 50` in `%APPDATA%\open-peripherals\config.toml`, restart the app, and expect a "Battery low" notification for the headset. Then set it back to 30.
- [ ] Kill test: Task Manager → Details → End task. Starting the app again should remove the dead tray icon.
- [ ] Full-screen game: the taskbar indicator must not appear over it.
- [ ] Light/dark mode switch: the tray icon, the indicator and the flyout follow it.

## M5: mouse (PRO X SUPERLIGHT 2)
Confirmed already: DPI and polling-rate writes, the onboard-mode refusal, and host mode resetting on power-off.
- [ ] Optional: host mode survives a receiver replug (`op set "PRO X" host_mode on`, `dpi 800`, replug the receiver, `op get`, then `host_mode off`).
- [ ] Optional: G HUB's DPI page reflects `op set "PRO X" dpi 1200`.

## M6: headset (Cloud III S Wireless)
Confirmed already: reading battery, charging, link, sidetone, mic mute, voice prompts and auto-off. **No write has been sent to the headset yet.**
- [ ] Sidetone: `op set Cloud sidetone on`, speak, and you should hear yourself. Then `op set Cloud sidetone off`.
- [ ] Mic mute: `op set Cloud mic.mute on`, and the headset should signal mute. Then `op set Cloud mic.mute off`.
- [ ] Voice prompts: `op set Cloud voice_prompts off`, power-cycle the headset, and there should be no spoken announcement. Then `op set Cloud voice_prompts on`.
- [ ] Auto power-off: `op set Cloud auto_off.minutes 10`; NGENUITY should show 10 min. Then `op set Cloud auto_off.minutes 20`.

When all four pass, set `confirmed: true` on `CLOUD_III_S_WIRELESS` in `crates/op-protocols/src/hyperx.rs`, which makes the device `Verified`.

(`op` here is `cargo run -q -p op-cli --`.)
