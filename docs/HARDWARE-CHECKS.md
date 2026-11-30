# Hardware checks to run at the end

The code for these is built and unit-tested against recorded or documented bytes, but the behaviour on your devices is not confirmed yet. You chose to run them once the project is complete (2026-11-28). Run each command from `E:\GitHub\OpenMode`. Every write command prints `old -> new (read back from the device)`, and every pair restores your value.

**Before a write:** run `om get` first, note the values, and close G HUB and NGENUITY so they don't fight the change.

## M4: tray app
- [ ] Leave `OpenMode.exe` running for a full day. The tray icon, the taskbar indicator and the flyout should keep showing the right batteries, with no crash. A crash would leave `%APPDATA%\OpenMode\crash.log`.
- [ ] Notification: set `low_battery_percent = 50` in `%APPDATA%\OpenMode\config.toml`, restart the app, and expect a "Battery low" notification for the headset. Then set it back to 30.
- [ ] Kill test: Task Manager → Details → End task. Starting the app again should remove the dead tray icon.
- [ ] Full-screen game: the taskbar indicator must not appear over it.
- [ ] Light/dark mode switch: the tray icon, the indicator and the flyout follow it.

## M5: mouse (PRO X SUPERLIGHT 2)
Confirmed already: DPI and polling-rate writes, the onboard-mode refusal, and host mode resetting on power-off.
- [ ] Optional: host mode survives a receiver replug (`om set "PRO X" host_mode on`, `dpi 800`, replug the receiver, `om get`, then `host_mode off`).
- [ ] Optional: G HUB's DPI page reflects `om set "PRO X" dpi 1200`.

## M6: headset (Cloud III S Wireless)
Confirmed already: reading battery, charging, link, sidetone, mic mute, voice prompts and auto-off. **No write has been sent to the headset yet.**
- [ ] Sidetone: `om set Cloud sidetone on`, speak, and you should hear yourself. Then `om set Cloud sidetone off`.
- [ ] Mic mute: `om set Cloud mic.mute on`, and the headset should signal mute. Then `om set Cloud mic.mute off`.
- [ ] Voice prompts: `om set Cloud voice_prompts off`, power-cycle the headset, and there should be no spoken announcement. Then `om set Cloud voice_prompts on`.
- [ ] Auto power-off: `om set Cloud auto_off.minutes 10`; NGENUITY should show 10 min. Then `om set Cloud auto_off.minutes 20`.

The headset is already marked `Verified` at your request (2026-11-28); these checks confirm the writes.

## M8: profiles and app rules
Done 2026-11-29: every check below passed on the SUPERLIGHT 2. Profiles write only values that differ, host mode first.
- [x] Make a profile: Open → Profiles → New profile (it saves what the devices have now). Name it, e.g. "Normal".
- [x] Second profile: set the mouse to 800 DPI on its page, Profiles → New profile, name it "Game". Then use "Normal": the mouse goes back to its DPI. Use "Game": 800 DPI.
- [x] Re-apply on connect: with "Game" in use, switch the mouse off and on. Within a few seconds it is in host mode at 800 DPI again (`om get "PRO X"`).
- [x] Charging cable: plug the mouse in while "Game" is in use. On the cable it is a different device (`046d:c09b/…`); the profile still applies (matched by name).
- [x] Tray menu: right-click → Profile ▸ shows both, the one in use checked; picking one switches.
- [x] App rule (done-when for M8): Profiles → select "Game" → Add rule → pick a game (or `notepad.exe` to try it). Alt-tab into it: DPI switches at once. Alt-tab away: it stays. Close the app: back to "Normal".
- [x] Restart the tray app: the profile you picked is still in use (`profile = …` in config.toml).

(`om` here is `cargo run -q -p om-cli --`.)

## M8: DPI button (S5, `om spy`)
**Close G HUB first** (tray icon → Quit, and check `lghub_agent.exe` is gone in Task Manager): it drives the same feature. Each command shows the mouse's state first, asks before every change, and puts everything back on Ctrl+C.
- [x] Spy: `om spy listen`. Done 2026-11-29: 1 left, 2 right, 3 wheel, 4 back, 5 forward. Press each button once; note which number each one is (expect 1 left, 2 right, 3 wheel, 4 back, 5 forward). Clicks keep working. Ctrl+C.
- [x] Click off: `om spy disable 5` (done 2026-11-29, works) (or the forward button's number). In a browser, forward should do nothing while `om spy` still prints the press. Ctrl+C: forward works again.
- [x] Power-off brings it back (done 2026-11-29: yes on battery; NOT while on the charging cable, which keeps it powered): `om spy disable 5 --keep`, check forward is dead, switch the mouse off and on, run `om spy`. Expect mapping `1 2 3 4 5` and forward working. If not: `om spy restore`.

## M8: DPI stages
G HUB closed. Done 2026-11-29: all passed. Uses the app (tray + window), not `om`.
- [x] Profiles → select a profile with the mouse in it → DPI stages: Add stage until you have e.g. 400 / 800 / 1600, Button: Forward. Use this profile. The mouse page shows the stage tiles with ACTIVE on one.
- [x] Press forward: DPI steps to the next stage (the tile and the big number follow); the browser no longer goes forward.
- [x] Stop using (or pick a profile without stages): forward goes forward again (`om spy` shows mapping `1 2 3 4 5`).
- [x] Exit the tray app with stages running: forward works again afterwards.
- [x] Crash repair: with stages running, end `OpenMode.exe` in Task Manager (forward stays dead). Start the app again: forward works again once the mouse is read (stages start again if the profile is still picked; otherwise the button is repaired).

## M9: buttons (PRO X 2 page → Buttons, and `om buttons`)
The PRO X SUPERLIGHT 2 has no 0x1B04. So "another mouse button" and "off" go through its 0x8110 mapping, done by the mouse itself. Keys, media and DPI actions divert the button to OpenMode, which sends them while it runs.

Buttons and DPI stages are now set on the mouse page and kept in `%APPDATA%\OpenMode\cache.toml`. A profile only saves them (Save current settings) and restores them (Use this profile).

**Before you start:** close G HUB (it drives the same mapping) and switch the mouse to host mode on its page.

**Re-run the M8 DPI-stage checks above** the new way:
- Add stages with "Add stage" on the PRO X 2 page.
- Buttons → Forward → DPI → DPI stages.
- Stop using a profile no longer resets them; Back to default does.

In the app (PRO X 2 → Edit buttons):
- [x] Mouse: Back → Mouse → Forward. In a browser, back goes forward. The mouse page's Buttons panel shows "Back → Forward". **Confirmed by you, 2026-11-30: button mapping works.**
- [ ] Keys: Back → Keys → Record, press Ctrl+C. The field shows `Ctrl + C`. Select text and press back, then paste: it was copied. Hold back in a text editor with Shift recorded: Shift stays held while the button is.
- [ ] Common keys: Back → Alt + Tab switches windows.
- [ ] Media: Forward → Media → Volume up; each press raises the volume. Then Play / pause, with a video playing.
- [ ] DPI shift: Forward → DPI → DPI shift, 400 DPI. Holding forward makes the cursor slow; letting go brings the DPI back.
- [ ] DPI up / down: with stages 400 / 800 / 1600, the DPI steps through them and stops at the ends.
- [ ] Off: Wheel click → Off; middle click does nothing. Left click offers no Off.
- [ ] Back to default and Reset all buttons put the buttons back (`om buttons "PRO X"` shows every button "(default)").
- [ ] Kept: set Back → Ctrl+C, quit the tray app (back goes back again while it's closed), and start it again: Back → Ctrl+C is back once the mouse is read. Same after switching the mouse off and on, once host mode is on again.
- [ ] Profiles: with Back → Ctrl+C, Save current settings on a profile. The profile lists "Back: Ctrl + C". Change Back to Default, then Use this profile: Back → Ctrl + C again.
- [ ] Crash repair: with a remap in use, end `OpenMode.exe` in Task Manager. The remap stays. Start the app again and it's applied again. `cache.toml` lists the mouse under `buttons_changed` only while something is changed.
- [ ] A game: bind a game action to a key (e.g. F13) set on a side button. It works in game, or the game ignores injected keys (some anti-cheats do). Note which game and which result.

With `om buttons` (quit the tray app first: its engine puts the buttons back to the saved setup):
- [ ] `om buttons "PRO X"` lists 5 buttons (1 Left click … 5 Forward), targets `1 2 3 4 5` and "off".
- [ ] `om buttons "PRO X" set 4 5` makes back go forward. `om buttons "PRO X" reset` puts it back.
- [ ] `om buttons "PRO X" set 1 off` is refused ("no button would do a left click"), and nothing is written.

0x1B04 (remap onto another control of its group, divert): no mouse here has it. Mark it checked once someone runs this on such a mouse (an MX or G-series mouse with ReprogControlsV4).

## M9: lighting (`om lighting`), for a device that has it
Neither of your devices has HID++ lighting, so these wait for someone with a Logitech mouse or keyboard that lists 0x8070 or 0x8071 in `om features`. The device shows as `Untested`.
- [ ] `OP_TRACE=1 om lighting`: the zones and effects match the vendor app. Save the trace as `tests/fixtures/logitech/<device>-lighting.txt`.
- [ ] `om lighting DEVICE 0 static FF0000`: the zone turns red and reads back (0x8070), or "can't report it back" (0x8071).
- [ ] `om lighting DEVICE 0 off`, then back to what it was.

## M9: onboard memory (`om onboard`), read-only
Reads only; nothing is written. This capture is what onboard writes will be checked against later.
- [ ] Close G HUB, then `om onboard "PRO X" --save tests\fixtures\logitech\superlight2-c54d-onboard.txt`.
  - Expect format, profile count and sector size, and every directory CRC "ok".
  - Expect the profile "in use" to have the DPI stages and report rate that G HUB shows for its onboard memory. Earlier runs showed 2000 DPI and 1000 Hz after a power-on.
- [ ] Compare the buttons it lists with G HUB's onboard assignment for that profile.
- [ ] Commit the saved file. A test that replays it, and the onboard write path, come after it has been checked.
