# StatusPill

A short state label with a dot. It's used for connection, power and support level.

**The consumer provides:** the label text and a tone: `connected | charging | neutral | off | warn | danger`.

- Every pill carries a word. The dot and the color only back it up.
- `connected` and `charging` use `accent` on `accent-soft`. `warn` and `danger` use their soft grounds.
- `neutral` (Asleep, Read only) uses `ink-muted` on `surface-2`. `off` (Disconnected) draws a hollow dot.
- Show at most two pills per device: one for connection or power, one for support level.
- Labels are sentence case and one or two words: "Asleep", not "Device is sleeping".
