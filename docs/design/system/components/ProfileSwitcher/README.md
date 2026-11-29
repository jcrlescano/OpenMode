# ProfileSwitcher

The profile in use, at the top of the sidebar, above the devices, and a quick way to switch. It renders the engine's active profile (hand-picked or chosen by an app rule).

**The consumer provides:** the profiles (id, name), the active one, whether an app rule chose it, and `onPick(id | none)`.

- Closed: one row (`surface-1`, `line` border) with the profile's name, an "App rule" pill when a rule chose it, and a chevron. With nothing in use it reads "None".
- Open: the list unfolds in place below it (not a popover: it pushes the device list down, so nothing floats over it). "None" first, then the profiles; the one in use is checked in `accent`. "Manage profiles…" at the end opens the Profiles screen.
- Picking one uses it at once, like the tray menu (Profile ▸), and closes the list. While an app rule is in force, picking a profile changes the hand-picked one; the rule's profile stays until its app closes.
- Keyboard: Tab to the row, Enter or Space to open, Tab through the items, Esc to close.
