# BatteryGauge

A ten-segment battery meter. Each segment is 10%, and the exact percentage is shown next to it in `data` (or `data-xl` for the large size).

**The consumer provides:** `percent` (0–100 or none), `state` (`normal | low | critical | charging | unknown`), and `size` (`sm` in lists and the tray, `lg` on the device page).

- Round segments up: 87% lights 9 segments. Any value above 0% lights at least one.
- `low` and `critical` come from the user's thresholds (30% and 15% by default). Above them the fill is `ink`, so the gauge only takes color when it needs attention.
- `charging` fills with `accent` and always sits next to a "Charging" status pill. Never rely on the color alone.
- `unknown` (asleep, or never read) draws a dashed outline, no fill, and `--` as the value.
- Approximate readings (voltage tables, HID++ level bands) put `~` before the value: `~60%`.
- Don't animate the fill while charging. The app redraws only when the engine publishes a new reading.
