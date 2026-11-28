# SettingRow

One row for a generic device setting: a label and an optional description on the left, the control on the right. The app builds these rows automatically from each driver's `SettingDesc` list.

**The consumer provides:** `label`, an optional `description`, and one control: a Switch for `Toggle`, a Slider for `Range`, a SegmentedControl or dropdown for `Choice`.

- Rows are grouped by `Group`, with an uppercase `label` heading per group (PERFORMANCE, AUDIO, POWER, LIGHTING).
- Rows are separated by a `line` hairline, not by cards.
- If a setting failed to write, show a "Write failed" pill under the label and the device's real value in the control.
- Use `--wide` when the control needs the full width (DPI stages, button maps).
