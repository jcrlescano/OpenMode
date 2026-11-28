# Switch

An on/off control. It renders `SettingKind::Toggle`.

**The consumer provides:** `checked`, `onChange`, and an accessible label. In a SettingRow, the row's label is the switch's label.

- A switch acts immediately, with no Save button. The engine writes to the device and reads the value back. If the read-back differs, the switch returns to the device's value and the row shows a "Write failed" pill.
- When off, the track is `surface-2` with a `line-strong` border. When on, it's `accent` with an `on-accent` thumb.
