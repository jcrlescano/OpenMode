# Slider

A horizontal range with its value shown to the right in `data`. It renders `SettingKind::Range { min, max, step, unit }`.

**The consumer provides:** `min`, `max`, `step`, `value`, `unit`, and an accessible label.

- Show the value with its unit ("20 min", "60%", "1.0 mm").
- Send the write when the user releases the slider, not on every step, so the device isn't flooded with HID reports.
- If the device only accepts a few values (for example lift-off 1 or 2 mm), use a SegmentedControl instead.
