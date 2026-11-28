# SegmentedControl

Picks one value from 2 to 6 options. It renders `SettingKind::Choice` when there are few options.

**The consumer provides:** `options` (value and label), the selected value, and an accessible group label.

- Numeric options (Hz, mm) use the mono face. Put the unit in the row label ("Polling rate (Hz)"), not in every segment.
- With more than 6 options, use a dropdown instead.
- Only show options the device reports. For example, the HID++ 0x8060 bitmap decides which rates appear.
