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

The headset is already marked `Verified` at your request (2026-11-28); these checks confirm the writes.

## M8: profiles and app rules
No profile has been applied to a real device yet. Profiles write only values that differ, host mode first.
- [ ] Make a profile: Open → Profiles → New profile (it saves what the devices have now). Name it, e.g. "Normal".
- [ ] Second profile: set the mouse to 800 DPI on its page, Profiles → New profile, name it "Game". Then use "Normal": the mouse goes back to its DPI. Use "Game": 800 DPI.
- [ ] Re-apply on connect: with "Game" in use, switch the mouse off and on. Within a few seconds it is in host mode at 800 DPI again (`op get "PRO X"`).
- [ ] Charging cable: plug the mouse in while "Game" is in use. On the cable it is a different device (`046d:c09b/…`); the profile still applies (matched by name).
- [ ] Tray menu: right-click → Profile ▸ shows both, the one in use checked; picking one switches.
- [ ] App rule (done-when for M8): Profiles → select "Game" → Add rule → pick a game (or `notepad.exe` to try it). Alt-tab into it: DPI switches at once. Alt-tab away: it stays. Close the app: back to "Normal".
- [ ] Restart the tray app: the profile you picked is still in use (`profile = …` in config.toml).

(`op` here is `cargo run -q -p op-cli --`.)

## M8: DPI button (S5, `op spy`)
**Close G HUB first** (tray icon → Quit, and check `lghub_agent.exe` is gone in Task Manager): it drives the same feature. Each command shows the mouse's state first, asks before every change, and puts everything back on Ctrl+C.
- [x] Spy: `op spy listen`. Done 2026-11-29: 1 left, 2 right, 3 wheel, 4 back, 5 forward. Press each button once; note which number each one is (expect 1 left, 2 right, 3 wheel, 4 back, 5 forward). Clicks keep working. Ctrl+C.
- [x] Click off: `op spy disable 5` (done 2026-11-29, works) (or the forward button's number). In a browser, forward should do nothing while `op spy` still prints the press. Ctrl+C: forward works again.
- [x] Power-off brings it back (done 2026-11-29: yes on battery; NOT while on the charging cable, which keeps it powered): `op spy disable 5 --keep`, check forward is dead, switch the mouse off and on, run `op spy`. Expect mapping `1 2 3 4 5` and forward working. If not: `op spy restore`.

## M8: DPI stages
G HUB closed. Uses the app (tray + window), not `op`.
- [ ] Profiles → select a profile with the mouse in it → DPI stages: Add stage until you have e.g. 400 / 800 / 1600, Button: Forward. Use this profile. The mouse page shows the stage tiles with ACTIVE on one.
- [ ] Press forward: DPI steps to the next stage (the tile and the big number follow); the browser no longer goes forward.
- [ ] Stop using (or pick a profile without stages): forward goes forward again (`op spy` shows mapping `1 2 3 4 5`).
- [ ] Exit the tray app with stages running: forward works again afterwards.
- [ ] Crash repair: with stages running, end `open-peripherals.exe` in Task Manager (forward stays dead). Start the app again: forward works again once the mouse is read (stages start again if the profile is still picked; otherwise the button is repaired).
