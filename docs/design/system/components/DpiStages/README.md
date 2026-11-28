# DpiStages

Edits the mouse's DPI stages and shows which one is active. It renders the typed `Dpi` capability.

**The consumer provides:** `stages` (a list of DPI values), the `active` index, and `caps` (min, max, step, max stages).

- Clicking a tile makes that stage active. Double-clicking, or pressing Enter, edits its value in place, snapped to `step`.
- The active stage gets an `accent` border and label. The mouse's own DPI button changes it live through push events.
- Hide "Add stage" once the stage count reaches `caps.max_stages`.
- Put a caption under the tiles with the range, step and HID++ feature. This helps when people report bugs.
