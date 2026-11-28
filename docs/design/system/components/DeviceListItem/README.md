# DeviceListItem

A row in the sidebar device list: a device glyph, its name, and one line of meta (battery and connection).

**The consumer provides:** `kind` (picks the glyph), `name`, `percent`, `state`, `transport` (Lightspeed, Bolt, USB, Bluetooth), and `selected`.

- The percentage uses the same color rule as BatteryGauge: `ink`, then `warn` or `danger` past the thresholds, `accent` while charging. A word ("Low", "Charging") always comes after it.
- Offline or asleep devices stay in the list with a muted name and their last reading with its time.
- The selected row uses `accent-soft`, and its glyph is outlined in `accent`.
- Long names are cut off with an ellipsis. The full name shows on the device page.
